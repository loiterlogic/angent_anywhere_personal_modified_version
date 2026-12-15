//! Embedded SQL migrations and the Alembic baseline compatibility check.
//!
//! Startup never runs DDL: `aa-server migrate` applies the expand migrations
//! explicitly after verifying the Alembic baseline revision, and `/health/ready`
//! only reads the recorded versions.

use sqlx::{Connection, PgPool, Row};

pub const BASELINE_REVISION: &str = "v2_64";
pub const BASELINE_SCHEMA_VERSION: &str = "2.64";
const MIGRATION_LOCK_ID: i64 = 0x4141_5253_0000_0001;

pub const MIGRATIONS: &[(&str, &str)] = &[(
    "0001_v3_expand",
    include_str!("../migrations/0001_v3_expand.sql"),
)];

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct SchemaStatus {
    pub alembic_revision: Option<String>,
    pub schema_version: String,
    pub applied_v3_migrations: Vec<String>,
    pub current: bool,
}

pub fn schema_version_for_revision(revision: Option<&str>) -> String {
    let Some(revision) = revision else {
        return "unversioned".to_string();
    };
    if let Some(rest) = revision.strip_prefix('v') {
        if let Some((major, minor)) = rest.split_once('_') {
            if let (Ok(major), Ok(minor)) = (major.parse::<u32>(), minor.parse::<u32>()) {
                return format!("{major}.{minor}");
            }
        }
    }
    revision.to_string()
}

pub async fn read_schema_status(pool: &PgPool) -> Result<SchemaStatus, sqlx::Error> {
    let revision: Option<String> =
        match sqlx::query_scalar::<_, String>("SELECT version_num FROM alembic_version LIMIT 1")
            .fetch_optional(pool)
            .await
        {
            Ok(row) => row,
            Err(sqlx::Error::Database(error)) if error.code().as_deref() == Some("42P01") => None,
            Err(error) => return Err(error),
        };
    let applied: Vec<String> = match sqlx::query_scalar::<_, String>(
        "SELECT version FROM aa_schema_migrations ORDER BY version",
    )
    .fetch_all(pool)
    .await
    {
        Ok(rows) => rows,
        Err(sqlx::Error::Database(error)) if error.code().as_deref() == Some("42P01") => Vec::new(),
        Err(error) => return Err(error),
    };
    let baseline_ok = revision.as_deref() == Some(BASELINE_REVISION);
    let migrations_ok = MIGRATIONS
        .iter()
        .all(|(name, _)| applied.iter().any(|value| value == name));
    Ok(SchemaStatus {
        schema_version: schema_version_for_revision(revision.as_deref()),
        alembic_revision: revision,
        applied_v3_migrations: applied,
        current: baseline_ok && migrations_ok,
    })
}

/// Apply the v3 expand migrations. Safe to run repeatedly; refuses to run on an
/// unexpected Alembic baseline so the Rust and Python servers cannot drift.
pub async fn run_migrations(pool: &PgPool) -> Result<Vec<String>, String> {
    let mut connection = pool
        .acquire()
        .await
        .map_err(|error| format!("acquire migration connection: {error}"))?;
    sqlx::query("SELECT pg_advisory_lock($1)")
        .bind(MIGRATION_LOCK_ID)
        .execute(&mut *connection)
        .await
        .map_err(|error| format!("acquire migration lock: {error}"))?;

    let result = migrate_locked(&mut connection).await;

    let _ = sqlx::query("SELECT pg_advisory_unlock($1)")
        .bind(MIGRATION_LOCK_ID)
        .execute(&mut *connection)
        .await;
    result
}

async fn migrate_locked(
    connection: &mut sqlx::pool::PoolConnection<sqlx::Postgres>,
) -> Result<Vec<String>, String> {
    let revision: Option<String> =
        match sqlx::query_scalar::<_, String>("SELECT version_num FROM alembic_version LIMIT 1")
            .fetch_optional(&mut **connection)
            .await
        {
            Ok(row) => row,
            Err(sqlx::Error::Database(error)) if error.code().as_deref() == Some("42P01") => None,
            Err(error) => return Err(format!("read alembic version: {error}")),
        };
    match revision.as_deref() {
        Some(value) if value == BASELINE_REVISION => {}
        Some(value) => {
            return Err(format!(
                "database schema revision is {value}, but aa-server expects {BASELINE_REVISION}; run the Python migration first"
            ))
        }
        None => {
            return Err(
                "database is not versioned; run `uv run python -m agent_server.infra.db.migrations upgrade` first"
                    .to_string(),
            )
        }
    }

    sqlx::query(
        "CREATE TABLE IF NOT EXISTS aa_schema_migrations (\
         version TEXT PRIMARY KEY, applied_at TEXT NOT NULL)",
    )
    .execute(&mut **connection)
    .await
    .map_err(|error| format!("create migration table: {error}"))?;

    let mut applied_now = Vec::new();
    for (version, sql) in MIGRATIONS {
        let exists: Option<String> =
            sqlx::query_scalar("SELECT version FROM aa_schema_migrations WHERE version = $1")
                .bind(*version)
                .fetch_optional(&mut **connection)
                .await
                .map_err(|error| format!("read migration state: {error}"))?;
        if exists.is_some() {
            continue;
        }
        let mut transaction = (**connection)
            .begin()
            .await
            .map_err(|error| format!("begin migration {version}: {error}"))?;
        sqlx::raw_sql(sql)
            .execute(&mut *transaction)
            .await
            .map_err(|error| format!("apply migration {version}: {error}"))?;
        sqlx::query("INSERT INTO aa_schema_migrations (version, applied_at) VALUES ($1, $2)")
            .bind(*version)
            .bind(crate::time::utc_now())
            .execute(&mut *transaction)
            .await
            .map_err(|error| format!("record migration {version}: {error}"))?;
        transaction
            .commit()
            .await
            .map_err(|error| format!("commit migration {version}: {error}"))?;
        applied_now.push((*version).to_string());
    }
    Ok(applied_now)
}

pub async fn baseline_row(pool: &PgPool) -> Result<Option<String>, sqlx::Error> {
    let row = sqlx::query("SELECT version_num FROM alembic_version LIMIT 1")
        .fetch_optional(pool)
        .await?;
    Ok(row.and_then(|value| value.try_get::<String, _>("version_num").ok()))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn maps_alembic_revisions_to_user_facing_versions() {
        assert_eq!(schema_version_for_revision(Some("v2_64")), "2.64");
        assert_eq!(schema_version_for_revision(Some("v2_5")), "2.5");
        assert_eq!(schema_version_for_revision(Some("custom")), "custom");
        assert_eq!(schema_version_for_revision(None), "unversioned");
    }
}
