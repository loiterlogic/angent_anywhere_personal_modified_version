//! Embedded SQL migrations.
//!
//! `aa-server migrate` is the only migration authority. Fresh databases apply
//! the consolidated v2.64 baseline (`0000_baseline_v2_64.sql`) and then the
//! incremental v3 migrations. Databases previously upgraded by Alembic to
//! v2.64 are adopted without replaying DDL: the baseline receipt is recorded
//! and only migrations that were not applied yet run. Startup never executes
//! DDL; `/health/ready` only reads the recorded versions.

use sqlx::{Connection, PgPool};

pub const BASELINE_REVISION: &str = "v2_64";
pub const BASELINE_SCHEMA_VERSION: &str = "2.64";
pub const BASELINE_MIGRATION: &str = "0000_baseline_v2_64";
const MIGRATION_LOCK_ID: i64 = 0x4141_5253_0000_0001;

pub const MIGRATIONS: &[(&str, &str)] = &[
    (
        BASELINE_MIGRATION,
        include_str!("../migrations/0000_baseline_v2_64.sql"),
    ),
    (
        "0001_v3_expand",
        include_str!("../migrations/0001_v3_expand.sql"),
    ),
    (
        "0002_v3_experience",
        include_str!("../migrations/0002_v3_experience.sql"),
    ),
    (
        "0003_v3_search_messages",
        include_str!("../migrations/0003_v3_search_messages.sql"),
    ),
    (
        "0004_drop_search_index",
        include_str!("../migrations/0004_drop_search_index.sql"),
    ),
    (
        "0005_drop_unused_tables",
        include_str!("../migrations/0005_drop_unused_tables.sql"),
    ),
    (
        "0006_drop_fs_preview_tokens",
        include_str!("../migrations/0006_drop_fs_preview_tokens.sql"),
    ),
    (
        "0007_backfill_session_projects",
        include_str!("../migrations/0007_backfill_session_projects.sql"),
    ),
    (
        "0008_runtime_notices",
        include_str!("../migrations/0008_runtime_notices.sql"),
    ),
    (
        "0009_session_run_ids",
        include_str!("../migrations/0009_session_run_ids.sql"),
    ),
    (
        "0010_message_operations",
        include_str!("../migrations/0010_message_operations.sql"),
    ),
    (
        "0011_attachment_uploads",
        include_str!("../migrations/0011_attachment_uploads.sql"),
    ),
    (
        "0012_runtime_projections",
        include_str!("../migrations/0012_runtime_projections.sql"),
    ),
    (
        "0013_oauth_refresh_tokens",
        include_str!("../migrations/0013_oauth_refresh_tokens.sql"),
    ),
    (
        "0014_drop_unused_budget_registration",
        include_str!("../migrations/0014_drop_unused_budget_registration.sql"),
    ),
    (
        "0015_merge_trae_raccoon_into_claude",
        include_str!("../migrations/0015_merge_trae_raccoon_into_claude.sql"),
    ),
    (
        "0016_session_runtime_usage",
        include_str!("../migrations/0016_session_runtime_usage.sql"),
    ),
];

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct SchemaStatus {
    /// Legacy Alembic revision kept for compatibility with existing tooling.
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

async fn read_alembic_revision(pool: &PgPool) -> Result<Option<String>, sqlx::Error> {
    match sqlx::query_scalar::<_, String>("SELECT version_num FROM public.alembic_version LIMIT 1")
        .fetch_optional(pool)
        .await
    {
        Ok(row) => Ok(row),
        Err(sqlx::Error::Database(error)) if error.code().as_deref() == Some("42P01") => Ok(None),
        Err(error) => Err(error),
    }
}

async fn read_applied_migrations(pool: &PgPool) -> Result<Vec<String>, sqlx::Error> {
    match sqlx::query_scalar::<_, String>(
        "SELECT version FROM public.aa_schema_migrations ORDER BY version",
    )
    .fetch_all(pool)
    .await
    {
        Ok(rows) => Ok(rows),
        Err(sqlx::Error::Database(error)) if error.code().as_deref() == Some("42P01") => {
            Ok(Vec::new())
        }
        Err(error) => Err(error),
    }
}

pub async fn read_schema_status(pool: &PgPool) -> Result<SchemaStatus, sqlx::Error> {
    let revision = read_alembic_revision(pool).await?;
    let applied = read_applied_migrations(pool).await?;
    let baseline_recorded = applied.iter().any(|value| value == BASELINE_MIGRATION);
    let baseline_ok = baseline_recorded || revision.as_deref() == Some(BASELINE_REVISION);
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

/// Apply the embedded schema baseline and v3 migrations. Safe to run
/// repeatedly; fresh databases are initialized without Alembic, while an
/// existing v2.64 database is adopted without replaying its DDL.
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

fn is_missing_relation(error: &sqlx::Error) -> bool {
    matches!(
        error,
        sqlx::Error::Database(database) if database.code().as_deref() == Some("42P01")
    )
}

async fn migrate_locked(
    connection: &mut sqlx::pool::PoolConnection<sqlx::Postgres>,
) -> Result<Vec<String>, String> {
    let revision: Option<String> = match sqlx::query_scalar::<_, String>(
        "SELECT version_num FROM public.alembic_version LIMIT 1",
    )
    .fetch_optional(&mut **connection)
    .await
    {
        Ok(row) => row,
        Err(error) if is_missing_relation(&error) => None,
        Err(error) => return Err(format!("read alembic version: {error}")),
    };

    let table_count: i64 =
        sqlx::query_scalar("SELECT count(*) FROM pg_tables WHERE schemaname = 'public'")
            .fetch_one(&mut **connection)
            .await
            .map_err(|error| format!("inspect database tables: {error}"))?;
    let empty_database = table_count == 0;

    match revision.as_deref() {
        Some(BASELINE_REVISION) => {}
        Some(value) => {
            return Err(format!(
                "database schema revision is {value}, but aa-server supports empty databases or baseline {BASELINE_REVISION}"
            ))
        }
        None if !empty_database => {
            return Err(
                "database has tables but no schema revision; restore a backup or start from an empty database"
                    .to_string(),
            )
        }
        None => {}
    }

    sqlx::query(
        "CREATE TABLE IF NOT EXISTS public.aa_schema_migrations (\
         version TEXT PRIMARY KEY, applied_at TEXT NOT NULL)",
    )
    .execute(&mut **connection)
    .await
    .map_err(|error| format!("create migration table: {error}"))?;

    let mut applied_now = Vec::new();
    for (version, sql) in MIGRATIONS {
        let exists: Option<String> = sqlx::query_scalar(
            "SELECT version FROM public.aa_schema_migrations WHERE version = $1",
        )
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

        // A database already at the v2.64 Alembic baseline has all of the
        // baseline tables. Record the receipt instead of replaying CREATE DDL.
        let adopt_baseline = *version == BASELINE_MIGRATION
            && revision.as_deref() == Some(BASELINE_REVISION)
            && !empty_database;
        if !adopt_baseline {
            sqlx::raw_sql(sql)
                .execute(&mut *transaction)
                .await
                .map_err(|error| format!("apply migration {version}: {error}"))?;
        }
        sqlx::query(
            "INSERT INTO public.aa_schema_migrations (version, applied_at) VALUES ($1, $2)",
        )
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
    read_alembic_revision(pool).await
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

    #[test]
    fn baseline_migration_is_embedded_first_and_has_no_psql_meta_commands() {
        assert_eq!(MIGRATIONS[0].0, BASELINE_MIGRATION);
        assert!(MIGRATIONS[0].1.contains("CREATE TABLE public.sessions"));
        assert!(MIGRATIONS[0]
            .1
            .contains("INSERT INTO public.alembic_version"));
        assert!(!MIGRATIONS[0].1.lines().any(|line| line.starts_with("\\")));
    }
}
