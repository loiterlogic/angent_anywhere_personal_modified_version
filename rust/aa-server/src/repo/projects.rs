//! Project (workspace) control-plane repository.
//!
//! Mirrors the Python `/api/v2/projects` CRUD paths: workspace normalization,
//! connector-state path rejection, per-user unique name and workspace checks,
//! auto-adoption of an existing workspace project, and the sidebar session
//! counters returned by `ProjectView`.

use crate::error::ApiError;
use crate::models::ProjectView;
use serde_json::json;
use sqlx::{PgPool, Row};

const CONNECTOR_STATE_SEGMENTS: [&str; 2] = [".agentary", ".agent-server"];
const CONNECTOR_STATE_WINDOWS_PARENTS: [&str; 4] = ["appdata", "localappdata", "roaming", "local"];

fn looks_windows(path: &str, device_os: Option<&str>) -> bool {
    device_os == Some("windows")
        || (path.len() >= 3
            && path.as_bytes()[1] == b':'
            && matches!(path.as_bytes()[2], b'/' | b'\\'))
        || path.starts_with("\\\\")
}

fn is_connector_state_path(path: &str) -> bool {
    let normalized = path.replace('\\', "/");
    let parts: Vec<&str> = normalized
        .split('/')
        .filter(|part| !part.is_empty())
        .collect();
    for (index, part) in parts.iter().enumerate() {
        let lowered = part.to_lowercase();
        if CONNECTOR_STATE_SEGMENTS.contains(&lowered.as_str()) {
            return true;
        }
        if lowered == "agentary"
            && index > 0
            && CONNECTOR_STATE_WINDOWS_PARENTS.contains(&parts[index - 1].to_lowercase().as_str())
        {
            return true;
        }
    }
    false
}

/// Normalize a workspace path the way Python's `_clean_workspace_path` does.
/// Returns `(display_path, workspace_key)`.
pub fn clean_workspace_path(
    path: &str,
    device_os: Option<&str>,
) -> Result<(String, String), String> {
    let cleaned = path.trim();
    if cleaned.is_empty() {
        return Err("workspacePath must not be empty".to_string());
    }
    if looks_windows(cleaned, device_os) {
        let absolute = cleaned.starts_with("\\\\")
            || (cleaned.len() >= 3
                && cleaned.as_bytes()[1] == b':'
                && matches!(cleaned.as_bytes()[2], b'/' | b'\\'));
        if !absolute {
            return Err("workspacePath must be an absolute path".to_string());
        }
        let display = cleaned.replace('/', "\\");
        let key = display.replace('\\', "/").to_lowercase();
        return Ok((display, key));
    }
    if !cleaned.starts_with('/') {
        return Err("workspacePath must be an absolute path".to_string());
    }
    let display = normalize_posix(cleaned);
    let key = display.clone();
    Ok((display, key))
}

fn normalize_posix(path: &str) -> String {
    let mut segments: Vec<&str> = Vec::new();
    for part in path.split('/') {
        match part {
            "" | "." => {}
            ".." => {
                segments.pop();
            }
            other => segments.push(other),
        }
    }
    let joined = segments.join("/");
    if joined.is_empty() {
        "/".to_string()
    } else {
        format!("/{joined}")
    }
}

fn project_select() -> String {
    "SELECT p.id, p.user_id, p.connector_id, p.name, p.workspace_path, \
     p.manually_created, p.pinned, p.pinned_at, p.created_at, p.updated_at, \
     COALESCE(sum(CASE WHEN s.id IS NOT NULL AND s.archived = 0 \
         AND s.kind <> 'subagent' THEN 1 ELSE 0 END), 0) AS active_session_count, \
     COALESCE(sum(CASE WHEN s.id IS NOT NULL AND s.archived = 1 \
         AND c.revoked = 0 AND s.kind <> 'subagent' THEN 1 ELSE 0 END), 0) AS archived_session_count, \
     max(COALESCE(NULLIF(s.latest_item_time, ''), NULLIF(s.last_activity_at, ''), s.created_at)) \
         AS last_activity_at \
     FROM projects p \
     JOIN connectors c ON c.id = p.connector_id \
     LEFT JOIN sessions s ON s.project_id = p.id".to_string()
}

fn project_from_row(row: &sqlx::postgres::PgRow) -> ProjectView {
    let active: i64 = row.try_get("active_session_count").unwrap_or(0);
    let archived: i64 = row.try_get("archived_session_count").unwrap_or(0);
    ProjectView {
        id: row.get("id"),
        user_id: row.get("user_id"),
        connector_id: row.get("connector_id"),
        name: row.get("name"),
        workspace_path: row.get("workspace_path"),
        manually_created: row.get("manually_created"),
        pinned: row
            .try_get::<i32, _>("pinned")
            .map(|value| value != 0)
            .unwrap_or(false),
        pinned_at: row.get("pinned_at"),
        active_session_count: active,
        sidebar_session_counts: json!({"active": active, "archived": archived}),
        last_activity_at: row.get("last_activity_at"),
        created_at: row.get("created_at"),
        updated_at: row.get("updated_at"),
    }
}

pub async fn list_projects(pool: &PgPool, user_id: &str) -> Result<Vec<ProjectView>, ApiError> {
    let query = format!(
        "{} WHERE p.user_id = $1 GROUP BY p.id \
         ORDER BY p.pinned DESC, p.pinned_at DESC NULLS LAST, \
         max(COALESCE(NULLIF(s.latest_item_time, ''), NULLIF(s.last_activity_at, ''), s.created_at)) DESC NULLS LAST, \
         p.updated_at DESC, p.id DESC",
        project_select()
    );
    let rows = sqlx::query(&query).bind(user_id).fetch_all(pool).await?;
    Ok(rows
        .iter()
        .map(project_from_row)
        .filter(|project| !is_connector_state_path(&project.workspace_path))
        .collect())
}

pub async fn get_project(
    pool: &PgPool,
    user_id: &str,
    project_id: &str,
) -> Result<ProjectView, ApiError> {
    let query = format!(
        "{} WHERE p.user_id = $1 AND p.id = $2 GROUP BY p.id LIMIT 1",
        project_select()
    );
    let row = sqlx::query(&query)
        .bind(user_id)
        .bind(project_id)
        .fetch_optional(pool)
        .await?
        .ok_or_else(|| ApiError::not_found("project not found"))?;
    Ok(project_from_row(&row))
}

pub struct NewProject<'a> {
    pub user_id: &'a str,
    pub connector_id: &'a str,
    pub name: &'a str,
    pub workspace_path: &'a str,
    pub manually_created: bool,
}

pub async fn create_project(pool: &PgPool, input: NewProject<'_>) -> Result<ProjectView, ApiError> {
    let cleaned_name = input.name.trim();
    if cleaned_name.is_empty() {
        return Err(ApiError::unprocessable("name must not be empty"));
    }
    if cleaned_name.chars().count() > 255 {
        return Err(ApiError::unprocessable(
            "name must be at most 255 characters",
        ));
    }
    let mut tx = pool.begin().await?;
    let device_os: Option<String> = sqlx::query_scalar(
        "SELECT device_os FROM connectors WHERE id = $1 AND user_id = $2 AND revoked = 0 \
         LIMIT 1 FOR SHARE",
    )
    .bind(input.connector_id)
    .bind(input.user_id)
    .fetch_optional(&mut *tx)
    .await?
    .ok_or_else(|| ApiError::not_found("connector not found"))?;
    let (cleaned_path, workspace_key) =
        clean_workspace_path(input.workspace_path, device_os.as_deref())
            .map_err(ApiError::unprocessable)?;
    if is_connector_state_path(&cleaned_path) {
        return Err(ApiError::unprocessable("workspace is Connector state"));
    }
    let existing_id: Option<String> = sqlx::query_scalar(
        "SELECT id FROM projects WHERE user_id = $1 AND connector_id = $2 AND workspace_key = $3 \
         LIMIT 1",
    )
    .bind(input.user_id)
    .bind(input.connector_id)
    .bind(&workspace_key)
    .fetch_optional(&mut *tx)
    .await?;

    let conflict_id = existing_id.clone().unwrap_or_default();
    if input.manually_created || existing_id.is_none() {
        let conflict: Option<String> = sqlx::query_scalar(
            "SELECT id FROM projects WHERE user_id = $1 AND name = $2 AND id <> $3 LIMIT 1",
        )
        .bind(input.user_id)
        .bind(cleaned_name)
        .bind(&conflict_id)
        .fetch_optional(&mut *tx)
        .await?;
        if conflict.is_some() {
            return Err(project_name_conflict(cleaned_name));
        }
    }

    let now = crate::time::utc_now();
    let project_id = match existing_id {
        Some(project_id) => {
            if input.manually_created {
                sqlx::query(
                    "UPDATE projects SET name = $2, workspace_path = $3, manually_created = TRUE, \
                     updated_at = $4 WHERE id = $1",
                )
                .bind(&project_id)
                .bind(cleaned_name)
                .bind(&cleaned_path)
                .bind(&now)
                .execute(&mut *tx)
                .await?;
            }
            project_id
        }
        None => {
            let id = format!("proj_{}", crate::repo::accounts::random_hex(10));
            let inserted = sqlx::query(
                "INSERT INTO projects (id, user_id, connector_id, name, workspace_path, \
                 workspace_key, manually_created, pinned, created_at, updated_at) \
                 VALUES ($1, $2, $3, $4, $5, $6, $7, 0, $8, $8)",
            )
            .bind(&id)
            .bind(input.user_id)
            .bind(input.connector_id)
            .bind(cleaned_name)
            .bind(&cleaned_path)
            .bind(&workspace_key)
            .bind(input.manually_created)
            .bind(&now)
            .execute(&mut *tx)
            .await;
            if let Err(error) = inserted {
                if is_unique_violation(&error) {
                    return Err(project_name_conflict(cleaned_name));
                }
                return Err(error.into());
            }
            id
        }
    };
    tx.commit().await?;
    get_project(pool, input.user_id, &project_id).await
}

fn is_unique_violation(error: &sqlx::Error) -> bool {
    matches!(
        error,
        sqlx::Error::Database(database) if database.is_unique_violation()
    )
}

fn project_name_conflict(name: &str) -> ApiError {
    ApiError::coded(
        axum::http::StatusCode::CONFLICT,
        "project_name_conflict",
        &format!("project name already exists: \"{name}\""),
    )
}

/// Find or auto-create the project that owns a connector session workspace.
///
/// Mirrors the Python server's `_ensure_project_for_workspace`: connector
/// sessions are grouped into workspace projects automatically, and an empty,
/// relative or Connector-state cwd stays unprojected. Returns the resolved
/// project id and normalized workspace path, or `None` when there is no
/// usable workspace.
pub async fn ensure_project_for_workspace(
    pool: &PgPool,
    connector_id: &str,
    workspace_path: Option<&str>,
    now: &str,
) -> Result<Option<(String, String)>, String> {
    let Some(raw) = workspace_path
        .map(str::trim)
        .filter(|value| !value.is_empty())
    else {
        return Ok(None);
    };
    for attempt in 0..3 {
        let connector: Option<(String, Option<String>)> = sqlx::query_as(
            "SELECT user_id, device_os FROM connectors WHERE id = $1 AND revoked = 0 LIMIT 1",
        )
        .bind(connector_id)
        .fetch_optional(pool)
        .await
        .map_err(|error| error.to_string())?;
        let Some((user_id, device_os)) = connector else {
            return Err("connector is not active".to_string());
        };
        let (cleaned_path, workspace_key) = match clean_workspace_path(raw, device_os.as_deref()) {
            Ok(value) => value,
            Err(_) => return Ok(None),
        };
        if is_connector_state_path(&cleaned_path) {
            return Ok(None);
        }
        let existing: Option<String> = sqlx::query_scalar(
            "SELECT id FROM projects WHERE user_id = $1 AND connector_id = $2 \
             AND workspace_key = $3 ORDER BY created_at ASC, id ASC LIMIT 1",
        )
        .bind(&user_id)
        .bind(connector_id)
        .bind(&workspace_key)
        .fetch_optional(pool)
        .await
        .map_err(|error| error.to_string())?;
        if let Some(project_id) = existing {
            return Ok(Some((project_id, cleaned_path)));
        }
        let existing_names: Vec<String> =
            sqlx::query_scalar("SELECT name FROM projects WHERE user_id = $1")
                .bind(&user_id)
                .fetch_all(pool)
                .await
                .map_err(|error| error.to_string())?;
        let base_name = cleaned_path
            .rsplit(['/', '\\'])
            .find(|part| !part.is_empty())
            .unwrap_or(&cleaned_path);
        let name = next_project_name(base_name, &existing_names);
        let project_id = format!("proj_{}", crate::repo::accounts::random_hex(10));
        let inserted = sqlx::query(
            "INSERT INTO projects (id, user_id, connector_id, name, workspace_path, \
             workspace_key, manually_created, pinned, created_at, updated_at) \
             VALUES ($1, $2, $3, $4, $5, $6, FALSE, 0, $7, $7)",
        )
        .bind(&project_id)
        .bind(&user_id)
        .bind(connector_id)
        .bind(&name)
        .bind(&cleaned_path)
        .bind(&workspace_key)
        .bind(now)
        .execute(pool)
        .await;
        match inserted {
            Ok(_) => return Ok(Some((project_id, cleaned_path))),
            Err(error) if is_unique_violation(&error) && attempt < 2 => continue,
            Err(error) => return Err(error.to_string()),
        }
    }
    Err("project resolution exhausted retries".to_string())
}

fn next_project_name(base: &str, existing_names: &[String]) -> String {
    let base: String = base.chars().take(255).collect();
    if !existing_names.iter().any(|name| name == &base) {
        return base;
    }
    let mut suffix = 1usize;
    loop {
        let ending = format!(" ({suffix})");
        let keep = 255usize.saturating_sub(ending.chars().count());
        let candidate = format!("{}{}", base.chars().take(keep).collect::<String>(), ending);
        if !existing_names.iter().any(|name| name == &candidate) {
            return candidate;
        }
        suffix += 1;
    }
}

pub async fn update_project(
    pool: &PgPool,
    user_id: &str,
    project_id: &str,
    name: Option<&str>,
    pinned: Option<bool>,
) -> Result<ProjectView, ApiError> {
    if name.is_none() && pinned.is_none() {
        return Err(ApiError::unprocessable(
            "at least one project field is required",
        ));
    }
    let current = get_project(pool, user_id, project_id).await?;
    let cleaned_name = match name {
        Some(value) => {
            let trimmed = value.trim();
            if trimmed.is_empty() {
                return Err(ApiError::unprocessable("name must not be empty"));
            }
            if trimmed.chars().count() > 255 {
                return Err(ApiError::unprocessable(
                    "name must be at most 255 characters",
                ));
            }
            Some(trimmed.to_string())
        }
        None => None,
    };
    if let Some(cleaned_name) = &cleaned_name {
        let conflict: Option<String> = sqlx::query_scalar(
            "SELECT id FROM projects WHERE user_id = $1 AND name = $2 AND id <> $3 LIMIT 1",
        )
        .bind(user_id)
        .bind(cleaned_name)
        .bind(project_id)
        .fetch_optional(pool)
        .await?;
        if conflict.is_some() {
            return Err(project_name_conflict(cleaned_name));
        }
    }
    let now = crate::time::utc_now();
    let pinned_at = match pinned {
        Some(true) if current.pinned => current.pinned_at.clone(),
        Some(true) => Some(now.clone()),
        Some(false) => None,
        None => current.pinned_at.clone(),
    };
    let result = sqlx::query(
        "UPDATE projects SET name = COALESCE($3, name), \
         pinned = COALESCE($4, pinned), pinned_at = $5, updated_at = $6 \
         WHERE id = $1 AND user_id = $2",
    )
    .bind(project_id)
    .bind(user_id)
    .bind(cleaned_name.clone())
    .bind(pinned.map(i32::from))
    .bind(&pinned_at)
    .bind(&now)
    .execute(pool)
    .await;
    match result {
        Ok(result) if result.rows_affected() == 0 => {
            return Err(ApiError::not_found("project not found"));
        }
        Ok(_) => {}
        Err(error) if is_unique_violation(&error) => {
            return Err(project_name_conflict(cleaned_name.as_deref().unwrap_or("")));
        }
        Err(error) => return Err(error.into()),
    }
    get_project(pool, user_id, project_id).await
}

pub async fn delete_project(
    pool: &PgPool,
    user_id: &str,
    project_id: &str,
) -> Result<i64, ApiError> {
    let mut tx = pool.begin().await?;
    let owned: Option<String> =
        sqlx::query_scalar("SELECT id FROM projects WHERE id = $1 AND user_id = $2 LIMIT 1")
            .bind(project_id)
            .bind(user_id)
            .fetch_optional(&mut *tx)
            .await?;
    if owned.is_none() {
        return Err(ApiError::not_found("project not found"));
    }
    let detached = sqlx::query("UPDATE sessions SET project_id = NULL WHERE project_id = $1")
        .bind(project_id)
        .execute(&mut *tx)
        .await?
        .rows_affected() as i64;
    sqlx::query("DELETE FROM projects WHERE id = $1 AND user_id = $2")
        .bind(project_id)
        .bind(user_id)
        .execute(&mut *tx)
        .await?;
    tx.commit().await?;
    Ok(detached)
}
