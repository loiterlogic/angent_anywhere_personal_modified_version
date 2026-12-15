//! Task metadata cards (`/api/v2/tasks`).
//!
//! Tasks are bookmarks for work a user wants to do; they never create sessions
//! themselves. Mirrors the Python list/get/create/update/delete and
//! link-session endpoints, including text length validation and the rule that a
//! linked session must belong to the same Connector.

use crate::error::ApiError;
use serde_json::{json, Value};
use sqlx::{PgPool, Row};

const PRIORITIES: [&str; 2] = ["normal", "high"];
const STATES: [&str; 3] = ["open", "done", "archived"];

fn clean_text(value: &str, field: &str, max_length: usize) -> Result<String, String> {
    let cleaned = value.trim();
    if cleaned.is_empty() {
        return Err(format!("{field} must not be empty"));
    }
    if cleaned.chars().count() > max_length {
        return Err(format!("{field} must be at most {max_length} characters"));
    }
    Ok(cleaned.to_string())
}

fn validate_priority(value: &str) -> Result<&str, String> {
    if PRIORITIES.contains(&value) {
        Ok(value)
    } else {
        Err("priority must be normal or high".to_string())
    }
}

fn validate_state(value: &str) -> Result<&str, String> {
    if STATES.contains(&value) {
        Ok(value)
    } else {
        Err("state must be open, done or archived".to_string())
    }
}

fn task_query() -> &'static str {
    "SELECT t.id, t.user_id, t.connector_id, t.project_id, p.name AS project_name, \
     c.name AS device_name, t.runtime, t.runtime_id, t.title, t.prompt, t.priority, \
     t.state, t.created_at, t.updated_at \
     FROM tasks t JOIN projects p ON p.id = t.project_id \
     JOIN connectors c ON c.id = t.connector_id"
}

async fn session_ids_by_task(
    pool: &PgPool,
    task_ids: &[String],
) -> Result<std::collections::HashMap<String, Vec<String>>, ApiError> {
    let mut map: std::collections::HashMap<String, Vec<String>> =
        task_ids.iter().map(|id| (id.clone(), Vec::new())).collect();
    if task_ids.is_empty() {
        return Ok(map);
    }
    let rows = sqlx::query(
        "SELECT task_id, session_id FROM task_sessions WHERE task_id = ANY($1) \
         ORDER BY created_at ASC, session_id ASC",
    )
    .bind(task_ids.to_vec())
    .fetch_all(pool)
    .await?;
    for row in rows {
        let task_id: String = row.get("task_id");
        let session_id: String = row.get("session_id");
        map.entry(task_id).or_default().push(session_id);
    }
    Ok(map)
}

fn task_from_row(row: &sqlx::postgres::PgRow, session_ids: Vec<String>) -> Value {
    json!({
        "id": row.get::<String, _>("id"),
        "userId": row.get::<String, _>("user_id"),
        "connectorId": row.get::<String, _>("connector_id"),
        "projectId": row.get::<String, _>("project_id"),
        "projectName": row.get::<String, _>("project_name"),
        "deviceName": row.get::<String, _>("device_name"),
        "runtime": row.get::<String, _>("runtime"),
        "runtimeId": row.get::<String, _>("runtime_id"),
        "title": row.get::<String, _>("title"),
        "prompt": row.get::<String, _>("prompt"),
        "priority": row.get::<String, _>("priority"),
        "state": row.get::<String, _>("state"),
        "sessionIds": session_ids,
        "createdAt": row.get::<String, _>("created_at"),
        "updatedAt": row.get::<String, _>("updated_at"),
    })
}

pub async fn list_tasks(
    pool: &PgPool,
    user_id: &str,
    state: Option<&str>,
) -> Result<Vec<Value>, ApiError> {
    let state = match state {
        Some(value) => Some(validate_state(value).map_err(ApiError::unprocessable)?),
        None => None,
    };
    let rows = sqlx::query(&format!(
        "{} WHERE t.user_id = $1 AND ($2::text IS NULL OR t.state = $2) \
         ORDER BY t.updated_at DESC, t.id DESC",
        task_query()
    ))
    .bind(user_id)
    .bind(state)
    .fetch_all(pool)
    .await?;
    let ids: Vec<String> = rows.iter().map(|row| row.get("id")).collect();
    let sessions = session_ids_by_task(pool, &ids).await?;
    Ok(rows
        .iter()
        .map(|row| {
            let id: String = row.get("id");
            task_from_row(row, sessions.get(&id).cloned().unwrap_or_default())
        })
        .collect())
}

pub async fn get_task(pool: &PgPool, user_id: &str, task_id: &str) -> Result<Value, ApiError> {
    let row = sqlx::query(&format!(
        "{} WHERE t.id = $1 AND t.user_id = $2 LIMIT 1",
        task_query()
    ))
    .bind(task_id)
    .bind(user_id)
    .fetch_optional(pool)
    .await?
    .ok_or_else(|| ApiError::not_found("task not found"))?;
    let sessions = session_ids_by_task(pool, &[task_id.to_string()]).await?;
    Ok(task_from_row(
        &row,
        sessions.get(task_id).cloned().unwrap_or_default(),
    ))
}

pub struct NewTask<'a> {
    pub user_id: &'a str,
    pub connector_id: &'a str,
    pub project_id: &'a str,
    pub runtime: &'a str,
    pub runtime_id: Option<&'a str>,
    pub title: &'a str,
    pub prompt: &'a str,
    pub priority: &'a str,
}

pub async fn create_task(pool: &PgPool, input: NewTask<'_>) -> Result<Value, ApiError> {
    let title = clean_text(input.title, "title", 200).map_err(ApiError::unprocessable)?;
    let prompt = clean_text(input.prompt, "prompt", 20_000).map_err(ApiError::unprocessable)?;
    let runtime = clean_text(input.runtime, "runtime", 100).map_err(ApiError::unprocessable)?;
    let runtime_id = clean_text(input.runtime_id.unwrap_or(&runtime), "runtimeId", 100)
        .map_err(ApiError::unprocessable)?;
    let priority = validate_priority(input.priority).map_err(ApiError::unprocessable)?;
    let mut tx = pool.begin().await?;
    let connector: Option<String> = sqlx::query_scalar(
        "SELECT id FROM connectors WHERE id = $1 AND user_id = $2 AND revoked = 0 LIMIT 1",
    )
    .bind(input.connector_id)
    .bind(input.user_id)
    .fetch_optional(&mut *tx)
    .await?;
    if connector.is_none() {
        return Err(ApiError::not_found("connector or project not found"));
    }
    let project: Option<String> = sqlx::query_scalar(
        "SELECT id FROM projects WHERE id = $1 AND user_id = $2 AND connector_id = $3 LIMIT 1",
    )
    .bind(input.project_id)
    .bind(input.user_id)
    .bind(input.connector_id)
    .fetch_optional(&mut *tx)
    .await?;
    if project.is_none() {
        return Err(ApiError::not_found("connector or project not found"));
    }
    let task_id = format!("task_{}", crate::repo::accounts::random_hex(10));
    let now = crate::time::utc_now();
    sqlx::query(
        "INSERT INTO tasks (id, user_id, connector_id, project_id, runtime, runtime_id, \
         title, prompt, priority, state, created_at, updated_at) \
         VALUES ($1, $2, $3, $4, $5, $6, $7, $8, $9, 'open', $10, $10)",
    )
    .bind(&task_id)
    .bind(input.user_id)
    .bind(input.connector_id)
    .bind(input.project_id)
    .bind(&runtime)
    .bind(&runtime_id)
    .bind(&title)
    .bind(&prompt)
    .bind(priority)
    .bind(&now)
    .execute(&mut *tx)
    .await?;
    tx.commit().await?;
    get_task(pool, input.user_id, &task_id).await
}

pub struct TaskPatch<'a> {
    pub title: Option<&'a str>,
    pub priority: Option<&'a str>,
    pub state: Option<&'a str>,
}

pub async fn update_task(
    pool: &PgPool,
    user_id: &str,
    task_id: &str,
    patch: TaskPatch<'_>,
) -> Result<Value, ApiError> {
    if patch.title.is_none() && patch.priority.is_none() && patch.state.is_none() {
        return Err(ApiError::unprocessable(
            "at least one task field is required",
        ));
    }
    let title = match patch.title {
        Some(value) => Some(clean_text(value, "title", 200).map_err(ApiError::unprocessable)?),
        None => None,
    };
    let priority = match patch.priority {
        Some(value) => Some(validate_priority(value).map_err(ApiError::unprocessable)?),
        None => None,
    };
    let state = match patch.state {
        Some(value) => Some(validate_state(value).map_err(ApiError::unprocessable)?),
        None => None,
    };
    let now = crate::time::utc_now();
    let result = sqlx::query(
        "UPDATE tasks SET title = COALESCE($3, title), \
         priority = COALESCE($4, priority), state = COALESCE($5, state), updated_at = $6 \
         WHERE id = $1 AND user_id = $2",
    )
    .bind(task_id)
    .bind(user_id)
    .bind(title)
    .bind(priority)
    .bind(state)
    .bind(&now)
    .execute(pool)
    .await?;
    if result.rows_affected() == 0 {
        return Err(ApiError::not_found("task not found"));
    }
    get_task(pool, user_id, task_id).await
}

pub async fn delete_task(pool: &PgPool, user_id: &str, task_id: &str) -> Result<(), ApiError> {
    let result = sqlx::query("DELETE FROM tasks WHERE id = $1 AND user_id = $2")
        .bind(task_id)
        .bind(user_id)
        .execute(pool)
        .await?;
    if result.rows_affected() == 0 {
        return Err(ApiError::not_found("task not found"));
    }
    Ok(())
}

pub async fn link_task_session(
    pool: &PgPool,
    user_id: &str,
    task_id: &str,
    session_id: &str,
) -> Result<Value, ApiError> {
    let mut tx = pool.begin().await?;
    let task =
        sqlx::query("SELECT id, connector_id FROM tasks WHERE id = $1 AND user_id = $2 LIMIT 1")
            .bind(task_id)
            .bind(user_id)
            .fetch_optional(&mut *tx)
            .await?;
    let Some(task) = task else {
        return Err(ApiError::not_found("task or session not found"));
    };
    let task_connector: String = task.get("connector_id");
    let session: Option<String> = sqlx::query_scalar(
        "SELECT s.id FROM sessions s JOIN connectors c ON c.id = s.connector_id \
         WHERE s.id = $1 AND c.user_id = $2 LIMIT 1",
    )
    .bind(session_id)
    .bind(user_id)
    .fetch_optional(&mut *tx)
    .await?;
    if session.is_none() {
        return Err(ApiError::not_found("task or session not found"));
    }
    let session_connector: String =
        sqlx::query_scalar("SELECT connector_id FROM sessions WHERE id = $1 LIMIT 1")
            .bind(session_id)
            .fetch_one(&mut *tx)
            .await?;
    if session_connector != task_connector {
        return Err(ApiError::unprocessable(
            "session belongs to a different device",
        ));
    }
    sqlx::query(
        "INSERT INTO task_sessions (task_id, session_id, created_at) VALUES ($1, $2, $3) \
         ON CONFLICT (task_id, session_id) DO NOTHING",
    )
    .bind(task_id)
    .bind(session_id)
    .bind(crate::time::utc_now())
    .execute(&mut *tx)
    .await?;
    tx.commit().await?;
    get_task(pool, user_id, task_id).await
}
