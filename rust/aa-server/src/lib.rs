//! `aa-server`: Rust data-plane slice of the Agents Anywhere server.
//!
//! Phase 2 scope implemented here: compatible auth token formats, connector
//! HTTP ingest with per-session group commit, session/timeline reads, durable
//! event recovery, and the dashboard/session WebSockets. Control-plane APIs
//! remain on the Python server until Phase 3.

pub mod auth;
pub mod config;
pub mod db;
pub mod error;
pub mod hub;
pub mod metrics;
pub mod migrations;
pub mod models;
pub mod queue_dispatcher;
pub mod repo;
pub mod routes;
pub mod setup_token;
pub mod state;
pub mod tickets;
pub mod time;

use axum::routing::{get, post, put};
use axum::Router;
use state::AppState;

pub fn build_router(state: AppState) -> Router {
    Router::new()
        .route("/api/v2/health", get(routes::health::health))
        .route("/api/v2/health/live", get(routes::health::health))
        .route("/api/v2/health/ready", get(routes::health::ready))
        .route("/api/v2/metrics", get(routes::health::metrics))
        .route("/api/v2/auth/config", get(routes::auth::config))
        .route(
            "/api/v2/announcement",
            get(routes::announcements::public_announcement),
        )
        .route(
            "/api/v2/admin/announcement",
            get(routes::announcements::get_settings).put(routes::announcements::update_settings),
        )
        .route(
            "/api/v2/admin/settings",
            get(routes::admin::get_settings).patch(routes::admin::patch_settings),
        )
        .route("/api/v2/admin/service", get(routes::health::admin_service))
        .route(
            "/api/v2/agents/{runtime}/model-catalog",
            get(routes::agents::model_catalog),
        )
        .route(
            "/api/v2/agents/{runtime}/permission-catalog",
            get(routes::agents::permission_catalog),
        )
        .route(
            "/api/v2/admin/users",
            get(routes::admin::list_users).post(routes::admin::create_user),
        )
        .route(
            "/api/v2/admin/users/{user_id}",
            axum::routing::patch(routes::admin::update_user).delete(routes::admin::delete_user),
        )
        .route("/api/v2/usage/settings", get(routes::usage::settings))
        .route(
            "/api/v2/usage/price",
            axum::routing::put(routes::usage::save_price),
        )
        .route(
            "/api/v2/usage/display",
            axum::routing::put(routes::usage::save_display),
        )
        .route(
            "/api/v2/usage/group",
            axum::routing::put(routes::usage::save_group),
        )
        .route(
            "/api/v2/usage/channel",
            axum::routing::put(routes::usage::save_channel),
        )
        .route(
            "/api/v2/auth/password-salt",
            post(routes::auth::password_salt),
        )
        .route("/api/v2/auth/login", post(routes::auth::login))
        .route("/api/v2/auth/me", get(routes::auth::me))
        .route("/api/v2/auth/register", post(routes::auth::register))
        .route("/api/v2/auth/me/profile", put(routes::auth::update_profile))
        .route(
            "/api/v2/auth/me/avatar",
            put(routes::auth::update_avatar).delete(routes::auth::clear_avatar),
        )
        .route("/api/v2/auth/me/email", put(routes::auth::bind_email))
        .route(
            "/api/v2/auth/change-password",
            post(routes::auth::change_password),
        )
        .route(
            "/api/v2/auth/mobile-login/qr",
            post(routes::auth::mobile_login_qr),
        )
        .route(
            "/api/v2/auth/mobile-login/request",
            post(routes::auth::mobile_login_request),
        )
        .route(
            "/api/v2/auth/mobile-login/status",
            post(routes::auth::mobile_login_status),
        )
        .route(
            "/api/v2/auth/mobile-login/confirm",
            post(routes::auth::mobile_login_confirm),
        )
        .route(
            "/api/v2/auth/mobile-login/exchange",
            post(routes::auth::mobile_login_exchange),
        )
        .route(
            "/api/v2/auth/mobile-login/refresh",
            post(routes::auth::mobile_login_refresh),
        )
        .route(
            "/api/v2/ws-ticket",
            post(routes::realtime::create_ws_ticket),
        )
        .route("/api/v2/sessions", get(routes::sessions::list))
        .route(
            "/api/v2/sessions/archive",
            post(routes::sessions::archive_many),
        )
        .route(
            "/api/v2/sessions/unarchive",
            post(routes::sessions::unarchive_many),
        )
        .route(
            "/api/v2/sessions/read",
            post(routes::sessions::mark_read_many),
        )
        .route(
            "/api/v2/sessions/list",
            get(routes::sessions::list_inventory),
        )
        .route(
            "/api/v2/sessions/{session_id}/meta",
            get(routes::sessions::meta).patch(routes::sessions::patch_meta),
        )
        .route(
            "/api/v2/sessions/{session_id}/timeline",
            get(routes::sessions::timeline),
        )
        .route(
            "/api/v2/sessions/{session_id}/events",
            get(routes::sessions::events),
        )
        .route(
            "/api/v2/sessions/{session_id}/snapshot",
            get(routes::sessions::snapshot),
        )
        .route(
            "/api/v2/sessions/{session_id}/subagents",
            get(routes::sessions::subagents),
        )
        .route(
            "/api/v2/sessions/{session_id}/runtime/state",
            get(routes::sessions::runtime_state),
        )
        .route(
            "/api/v2/sessions/{session_id}/goal",
            get(routes::goals::read).post(routes::goals::execute),
        )
        .route(
            "/api/v2/sessions/{session_id}/goal/operations/{operation_id}",
            get(routes::goals::operation),
        )
        .route(
            "/api/v2/sessions/{session_id}/runtime/capabilities",
            get(routes::sessions::runtime_capabilities),
        )
        .route(
            "/api/v2/sessions/{session_id}/runtime/catalogs/model",
            get(routes::sessions::runtime_model_catalog),
        )
        .route(
            "/api/v2/sessions/{session_id}/runtime/catalogs/permission",
            get(routes::sessions::runtime_permission_catalog),
        )
        .route(
            "/api/v2/sessions/{session_id}/runtime/selections",
            axum::routing::patch(routes::sessions::patch_runtime_selections),
        )
        .route(
            "/api/v2/runtime-workflows/sessions/{session_id}/configuration",
            get(routes::runtime_workflows::get_configuration)
                .post(routes::runtime_workflows::update_configuration),
        )
        .route(
            "/api/v2/runtime-workflows/sessions/{session_id}/tree",
            get(routes::runtime_workflows::session_tree),
        )
        .route(
            "/api/v2/runtime-workflows/sessions/{session_id}/position",
            post(routes::runtime_workflows::select_position),
        )
        .route(
            "/api/v2/runtime-workflows/sessions/{session_id}/close",
            post(routes::runtime_workflows::close_session),
        )
        .route(
            "/api/v2/runtime-workflows/sessions/{session_id}/operations",
            post(routes::runtime_workflows::agent_operation),
        )
        .route(
            "/api/v2/runtime-workflows/sessions/{session_id}/recover",
            post(routes::runtime_workflows::recover_session),
        )
        .route(
            "/api/v2/sessions/{session_id}/planning",
            get(routes::planning::read).post(routes::planning::execute),
        )
        .route(
            "/api/v2/sessions/{session_id}/planning/operations/{operation_id}",
            get(routes::planning::operation),
        )
        .route(
            "/api/v2/sessions/{session_id}/plans",
            get(routes::planning::plans),
        )
        .route(
            "/api/v2/sessions/{session_id}/plans/{plan_id}/{revision}",
            get(routes::planning::plan),
        )
        .route(
            "/api/v2/sessions/{session_id}/plans/{plan_id}/{revision}/markdown",
            get(routes::planning::plan_markdown),
        )
        .route(
            "/api/v2/sessions/{session_id}/ws",
            get(routes::sessions::session_ws),
        )
        .route(
            "/api/v2/sessions/{session_id}/shares",
            post(routes::shares::create),
        )
        .route(
            "/api/v2/public/shares/{share_id}",
            get(routes::shares::public_get),
        )
        .route(
            "/api/v2/sessions/{session_id}/runtime/messages",
            post(routes::sessions::runtime_message),
        )
        .route(
            "/api/v2/sessions/{session_id}/runtime/steer",
            post(routes::sessions::runtime_steer),
        )
        .route(
            "/api/v2/sessions/{session_id}/runtime/commands",
            get(routes::sessions::runtime_commands_list)
                .post(routes::sessions::runtime_command_execute),
        )
        .route(
            "/api/v2/sessions/{session_id}/runtime/notices",
            get(routes::sessions::runtime_notices),
        )
        .route(
            "/api/v2/sessions/{session_id}/runtime/notices/{notice_id}/respond",
            post(routes::sessions::runtime_notice_respond),
        )
        .route(
            "/api/v2/sessions/{session_id}/sync",
            post(routes::sessions::sync_session),
        )
        .route(
            "/api/v2/sessions/{session_id}/runtime/queue",
            get(routes::queue::read).delete(routes::queue::clear),
        )
        .route(
            "/api/v2/sessions/{session_id}/runtime/queue/resume",
            post(routes::queue::resume),
        )
        .route(
            "/api/v2/sessions/{session_id}/runtime/queue/order",
            axum::routing::put(routes::queue::reorder),
        )
        .route(
            "/api/v2/sessions/{session_id}/runtime/queue/{message_id}",
            axum::routing::patch(routes::queue::update_item).delete(routes::queue::delete_item),
        )
        .route(
            "/api/v2/sessions/{session_id}/runtime/queue/{message_id}/retry",
            post(routes::queue::retry_item),
        )
        .route(
            "/api/v2/sessions/{session_id}/runtime/queue/{message_id}/send-now",
            post(routes::queue::send_now),
        )
        .route(
            "/api/v2/sessions/{session_id}/runtime/interrupt",
            post(routes::sessions::runtime_interrupt),
        )
        .route("/api/v2/dashboard/ws", get(routes::realtime::dashboard_ws))
        .route(
            "/api/v2/.well-known/oauth-authorization-server",
            get(routes::oauth::authorization_server_metadata),
        )
        .route("/api/v2/pairing/start", post(routes::pairing::start))
        .route("/api/v2/pairing/claim", post(routes::pairing::claim))
        .route("/api/v2/pairing/poll", post(routes::pairing::poll))
        .route(
            "/api/v2/connector/auth",
            post(routes::connector::exchange_token),
        )
        .route("/api/v2/connector/ingest", post(routes::connector::ingest))
        .route(
            "/api/v2/connector/usage",
            post(routes::usage::ingest_connector_usage),
        )
        .route(
            "/api/v2/connector/ws",
            get(routes::connector_ws::connector_ws),
        )
        .route(
            "/api/v2/tasks",
            get(routes::tasks::list).post(routes::tasks::create),
        )
        .route(
            "/api/v2/tasks/{task_id}",
            get(routes::tasks::get)
                .patch(routes::tasks::patch)
                .delete(routes::tasks::delete),
        )
        .route(
            "/api/v2/tasks/{task_id}/sessions",
            post(routes::tasks::link_session),
        )
        .route(
            "/api/v2/projects",
            get(routes::projects::list).post(routes::projects::create),
        )
        .route(
            "/api/v2/projects/{project_id}",
            axum::routing::patch(routes::projects::update).delete(routes::projects::delete),
        )
        .route(
            "/api/v2/projects/{project_id}/sessions",
            get(routes::projects::list_sessions),
        )
        .route(
            "/api/v2/projects/{project_id}/sessions/archive-all",
            post(routes::projects::archive_sessions),
        )
        .route(
            "/api/v2/connectors",
            get(routes::connectors::list).post(routes::connectors::create),
        )
        .route(
            "/api/v2/connectors/{connector_id}",
            get(routes::connectors::get)
                .patch(routes::connectors::update)
                .delete(routes::connectors::delete),
        )
        .route(
            "/api/v2/connectors/{connector_id}/revoke",
            post(routes::connectors::revoke),
        )
        .route(
            "/api/v2/connectors/{connector_id}/preferences",
            get(routes::connectors::preferences),
        )
        .route(
            "/api/v2/connectors/{connector_id}/device-settings",
            get(routes::connectors::get_device_settings)
                .patch(routes::connectors::patch_device_settings),
        )
        .route(
            "/api/v2/connectors/{connector_id}/sessions/archive-all",
            post(routes::connectors::archive_all_sessions),
        )
        .route(
            "/api/v2/connectors/{connector_id}/protocol/capabilities",
            get(routes::connectors::removed_protocol_capabilities),
        )
        .route(
            "/api/v2/connectors/{connector_id}/metrics",
            get(routes::device_tools::metrics),
        )
        .route(
            "/api/v2/connectors/{connector_id}/power",
            get(routes::device_tools::power_state_get),
        )
        .route(
            "/api/v2/connectors/{connector_id}/power/inhibit",
            post(routes::device_tools::power_inhibit),
        )
        .route(
            "/api/v2/connectors/{connector_id}/power/display",
            post(routes::device_tools::power_display_off),
        )
        .route(
            "/api/v2/connectors/{connector_id}/power/profile",
            post(routes::device_tools::power_profile),
        )
        .route(
            "/api/v2/connectors/{connector_id}/apps",
            get(routes::device_tools::apps_list),
        )
        .route(
            "/api/v2/connectors/{connector_id}/apps/{app_id}/launch",
            post(routes::device_tools::apps_launch),
        )
        .route(
            "/api/v2/connectors/{connector_id}/runtime-types",
            get(routes::runtime_types::list_runtime_types),
        )
        .route(
            "/api/v2/connectors/{connector_id}/runtimes",
            get(routes::runtimes::list).post(routes::runtimes::create),
        )
        .route(
            "/api/v2/connectors/{connector_id}/runtimes/discover",
            post(routes::runtimes::discover),
        )
        .route(
            "/api/v2/connectors/{connector_id}/runtimes/{runtime_id}",
            get(routes::runtimes::get).patch(routes::runtimes::patch),
        )
        .route(
            "/api/v2/connectors/{connector_id}/runtimes/{runtime_id}/config",
            axum::routing::put(routes::runtimes::put_config)
                .delete(routes::runtimes::delete_config),
        )
        .route(
            "/api/v2/connectors/{connector_id}/runtimes/{runtime_id}/active",
            axum::routing::put(routes::runtimes::put_active),
        )
        .route(
            "/api/v2/connectors/{connector_id}/runtimes/{runtime_id}/capabilities",
            get(routes::runtime_control::capabilities),
        )
        .route(
            "/api/v2/connectors/{connector_id}/runtimes/{runtime_id}/catalogs/model",
            get(routes::runtime_control::model_catalog),
        )
        .route(
            "/api/v2/connectors/{connector_id}/runtimes/{runtime_id}/catalogs/permission",
            get(routes::runtime_control::permission_catalog),
        )
        .route(
            "/api/v2/connectors/{connector_id}/runtimes/{runtime_id}/commands",
            get(routes::runtime_control::commands),
        )
        .route(
            "/api/v2/connectors/{connector_id}/runtime-types/discover",
            post(routes::runtime_types::discover_runtime_types),
        )
        .with_state(state)
}
