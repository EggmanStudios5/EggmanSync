use std::path::Path;
use std::time::Duration;

use chrono::Utc;
use sqlx::sqlite::{SqliteConnectOptions, SqliteJournalMode, SqlitePoolOptions};
use sqlx::SqlitePool;
use uuid::Uuid;

use crate::auth::{hash_password, validate_credentials};
use crate::error::ServerError;

/// Opens the SQLite database pool with WAL mode, foreign keys, and embedded migrations.
pub async fn init_pool(db_path: &Path) -> Result<SqlitePool, ServerError> {
    if let Some(parent) = db_path.parent() {
        if !parent.as_os_str().is_empty() {
            std::fs::create_dir_all(parent)?;
        }
    }

    let options = SqliteConnectOptions::new()
        .filename(db_path)
        .create_if_missing(true)
        .journal_mode(SqliteJournalMode::Wal)
        .foreign_keys(true)
        .busy_timeout(Duration::from_secs(5));

    let pool = SqlitePoolOptions::new()
        .max_connections(8)
        .connect_with(options)
        .await?;

    sqlx::migrate!("./migrations")
        .run(&pool)
        .await
        .map_err(|err| ServerError::Internal(format!("database migration failed: {err}")))?;

    Ok(pool)
}

/// Seeds the initial admin user from `EGGMAN_ADMIN_USER`/`EGGMAN_ADMIN_PASS` when
/// no users exist yet. Returns `true` if a new admin was created.
pub async fn seed_admin_if_configured(
    pool: &SqlitePool,
    username: &str,
    password: &str,
) -> Result<bool, ServerError> {
    let trimmed_user = validate_credentials(username, password)?;
    let password_hash = hash_password(password)?;
    let user_id = Uuid::new_v4().to_string();
    let now = Utc::now().to_rfc3339();

    let mut tx = pool.begin().await?;
    let user_count: i64 = sqlx::query_scalar("SELECT COUNT(*) FROM users")
        .fetch_one(&mut *tx)
        .await?;

    if user_count > 0 {
        tx.rollback().await?;
        return Ok(false);
    }

    sqlx::query(
        "INSERT INTO users (id, username, password_hash, is_admin, created_at)
         VALUES (?, ?, ?, 1, ?)",
    )
    .bind(&user_id)
    .bind(&trimmed_user)
    .bind(&password_hash)
    .bind(&now)
    .execute(&mut *tx)
    .await?;

    tx.commit().await?;
    Ok(true)
}
