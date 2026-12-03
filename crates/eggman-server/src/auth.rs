use std::fs::OpenOptions;
use std::io::Write;
use std::path::Path;

use argon2::password_hash::rand_core::OsRng;
use argon2::password_hash::SaltString;
use argon2::{Argon2, PasswordHash, PasswordHasher, PasswordVerifier};
use axum::extract::{FromRequestParts, Path as AxumPath, State};
use axum::http::request::Parts;
use axum::http::{header, StatusCode};
use axum::Json;
use chrono::{DateTime, Duration, Utc};
use eggman_common::{
    hash_bytes, AuthTokenResponse, CreateDeviceTokenRequest, CreateDeviceTokenResponse,
    DeviceTokenDto, EGGMAN_TMP_PREFIX, LoginRequest, SetupAdminRequest, SetupStatusResponse,
    UserDto,
};
use jsonwebtoken::{decode, encode, DecodingKey, EncodingKey, Header, Validation};
use rand::RngCore;
use serde::{Deserialize, Serialize};
use sqlx::{FromRow, SqlitePool};
use uuid::Uuid;

use crate::error::ServerError;
use crate::AppState;

/// Prefix distinguishing long-lived revocable device tokens from signed JWTs.
pub const DEVICE_TOKEN_PREFIX: &str = "egm_";

/// Lifetime of interactive JWT bearer tokens (7 days).
const JWT_TTL_HOURS: i64 = 24 * 7;

#[derive(Debug, Serialize, Deserialize)]
struct JwtClaims {
    sub: String,
    username: String,
    is_admin: bool,
    iat: i64,
    exp: i64,
}

/// Authenticated user context extracted from a JWT or revocable device token.
#[derive(Debug, Clone)]
pub struct AuthUser {
    pub id: Uuid,
    pub username: String,
    pub is_admin: bool,
    pub device_name: Option<String>,
}

#[derive(Debug, FromRow)]
struct UserRow {
    id: String,
    username: String,
    password_hash: String,
    is_admin: i64,
    created_at: String,
}

#[derive(Debug, FromRow)]
struct DeviceTokenRow {
    id: String,
    device_name: String,
    created_at: String,
    last_used_at: Option<String>,
    revoked_at: Option<String>,
}

#[derive(Debug, FromRow)]
struct DeviceAuthLookupRow {
    device_token_id: String,
    device_name: String,
    revoked_at: Option<String>,
    user_id: String,
    username: String,
    is_admin: i64,
}

/// Validates interactive username and password constraints.
pub fn validate_credentials(username: &str, password: &str) -> Result<String, ServerError> {
    let trimmed = username.trim();
    if trimmed.len() < 3 || trimmed.len() > 64 {
        return Err(ServerError::bad_request(
            "INVALID_USERNAME",
            "username must be between 3 and 64 characters",
        ));
    }

    if !trimmed
        .chars()
        .all(|c| c.is_ascii_alphanumeric() || matches!(c, '.' | '_' | '-'))
    {
        return Err(ServerError::bad_request(
            "INVALID_USERNAME",
            "username may only contain ASCII letters, digits, '.', '_', or '-'",
        ));
    }

    if password.len() < 8 || password.len() > 128 {
        return Err(ServerError::bad_request(
            "INVALID_PASSWORD",
            "password must be between 8 and 128 characters",
        ));
    }

    Ok(trimmed.to_owned())
}

/// Hashes a plaintext password using Argon2id with a random salt.
pub fn hash_password(password: &str) -> Result<String, ServerError> {
    let salt = SaltString::generate(&mut OsRng);
    let argon2 = Argon2::default();
    argon2
        .hash_password(password.as_bytes(), &salt)
        .map(|h| h.to_string())
        .map_err(|err| ServerError::Internal(format!("password hashing failed: {err}")))
}

/// Verifies a plaintext password against a stored Argon2id PHC string.
pub fn verify_password(password: &str, phc_hash: &str) -> Result<bool, ServerError> {
    let parsed = PasswordHash::new(phc_hash)
        .map_err(|err| ServerError::Internal(format!("corrupt password hash: {err}")))?;
    Ok(Argon2::default()
        .verify_password(password.as_bytes(), &parsed)
        .is_ok())
}

/// Loads `configured` JWT secret if non-empty, or reads/generates `<data_dir>/.jwt_secret`.
pub fn load_or_create_jwt_secret(
    data_dir: &Path,
    configured: Option<String>,
) -> Result<String, ServerError> {
    if let Some(secret) = configured {
        let trimmed = secret.trim();
        if !trimmed.is_empty() {
            return Ok(trimmed.to_owned());
        }
    }

    std::fs::create_dir_all(data_dir)?;
    let secret_path = data_dir.join(".jwt_secret");
    if secret_path.is_file() {
        let existing = std::fs::read_to_string(&secret_path)?;
        let trimmed = existing.trim();
        if !trimmed.is_empty() {
            return Ok(trimmed.to_owned());
        }
    }

    let mut raw = [0u8; 32];
    rand::thread_rng().fill_bytes(&mut raw);
    let secret = bytes_to_hex(&raw);

    let tmp_path = data_dir.join(format!("{EGGMAN_TMP_PREFIX}{}", Uuid::new_v4()));
    let write_res = (|| -> Result<(), ServerError> {
        let mut opts = OpenOptions::new();
        opts.write(true).create_new(true);
        #[cfg(unix)]
        {
            use std::os::unix::fs::OpenOptionsExt;
            opts.mode(0o600);
        }
        let mut file = opts.open(&tmp_path)?;
        file.write_all(secret.as_bytes())?;
        file.flush()?;
        file.sync_all()?;
        Ok(())
    })();

    if let Err(err) = write_res {
        let _ = std::fs::remove_file(&tmp_path);
        return Err(err);
    }

    if let Err(err) = std::fs::rename(&tmp_path, &secret_path) {
        let _ = std::fs::remove_file(&tmp_path);
        return Err(ServerError::Io(err));
    }

    Ok(secret)
}

fn bytes_to_hex(bytes: &[u8]) -> String {
    const HEX: &[u8; 16] = b"0123456789abcdef";
    let mut out = String::with_capacity(bytes.len() * 2);
    for &b in bytes {
        out.push(HEX[(b >> 4) as usize] as char);
        out.push(HEX[(b & 0x0f) as usize] as char);
    }
    out
}

fn parse_uuid(raw: &str, field: &str) -> Result<Uuid, ServerError> {
    Uuid::parse_str(raw)
        .map_err(|err| ServerError::Internal(format!("invalid stored UUID for {field}: {err}")))
}

fn parse_datetime(raw: &str, field: &str) -> Result<DateTime<Utc>, ServerError> {
    DateTime::parse_from_rfc3339(raw)
        .map(|dt| dt.with_timezone(&Utc))
        .map_err(|err| ServerError::Internal(format!("invalid timestamp for {field}: {err}")))
}

fn user_dto_from_row(row: &UserRow) -> Result<UserDto, ServerError> {
    Ok(UserDto {
        id: parse_uuid(&row.id, "user.id")?,
        username: row.username.clone(),
        is_admin: row.is_admin != 0,
        created_at: parse_datetime(&row.created_at, "user.created_at")?,
    })
}

fn issue_jwt(user: &UserDto, secret: &str) -> Result<(String, DateTime<Utc>), ServerError> {
    let now = Utc::now();
    let expires_at = now + Duration::hours(JWT_TTL_HOURS);
    let claims = JwtClaims {
        sub: user.id.to_string(),
        username: user.username.clone(),
        is_admin: user.is_admin,
        iat: now.timestamp(),
        exp: expires_at.timestamp(),
    };

    let token = encode(
        &Header::default(),
        &claims,
        &EncodingKey::from_secret(secret.as_bytes()),
    )
    .map_err(|err| ServerError::Internal(format!("JWT signing failed: {err}")))?;

    Ok((token, expires_at))
}

/// Validates either a signed JWT or a revocable `egm_` device token against SQLite.
pub async fn authenticate_token(state: &AppState, token: &str) -> Result<AuthUser, ServerError> {
    let trimmed = token.trim();
    if trimmed.is_empty() {
        return Err(ServerError::Unauthorized("missing bearer token".to_owned()));
    }

    if trimmed.starts_with(DEVICE_TOKEN_PREFIX) {
        let token_hash = hash_bytes(trimmed.as_bytes());
        let row: Option<DeviceAuthLookupRow> = sqlx::query_as(
            "SELECT dt.id AS device_token_id,
                    dt.device_name AS device_name,
                    dt.revoked_at AS revoked_at,
                    u.id AS user_id,
                    u.username AS username,
                    u.is_admin AS is_admin
             FROM device_tokens dt
             JOIN users u ON u.id = dt.user_id
             WHERE dt.token_hash = ?",
        )
        .bind(&token_hash)
        .fetch_optional(&state.pool)
        .await?;

        let record = row.ok_or_else(|| ServerError::Unauthorized("invalid device token".to_owned()))?;
        if record.revoked_at.is_some() {
            return Err(ServerError::Unauthorized(
                "device token has been revoked".to_owned(),
            ));
        }

        let now = Utc::now().to_rfc3339();
        sqlx::query("UPDATE device_tokens SET last_used_at = ? WHERE id = ?")
            .bind(&now)
            .bind(&record.device_token_id)
            .execute(&state.pool)
            .await?;

        return Ok(AuthUser {
            id: parse_uuid(&record.user_id, "user.id")?,
            username: record.username,
            is_admin: record.is_admin != 0,
            device_name: Some(record.device_name),
        });
    }

    let token_data = decode::<JwtClaims>(
        trimmed,
        &DecodingKey::from_secret(state.jwt_secret.as_bytes()),
        &Validation::default(),
    )
    .map_err(|_| ServerError::Unauthorized("invalid or expired access token".to_owned()))?;

    let user_id = Uuid::parse_str(&token_data.claims.sub)
        .map_err(|_| ServerError::Unauthorized("malformed token subject".to_owned()))?;

    let row: Option<UserRow> = sqlx::query_as(
        "SELECT id, username, password_hash, is_admin, created_at FROM users WHERE id = ?",
    )
    .bind(user_id.to_string())
    .fetch_optional(&state.pool)
    .await?;

    let user = row.ok_or_else(|| ServerError::Unauthorized("user no longer exists".to_owned()))?;
    Ok(AuthUser {
        id: parse_uuid(&user.id, "user.id")?,
        username: user.username,
        is_admin: user.is_admin != 0,
        device_name: None,
    })
}

fn extract_bearer_or_query_token(parts: &Parts) -> Option<String> {
    if let Some(auth_val) = parts.headers.get(header::AUTHORIZATION) {
        if let Ok(auth_str) = auth_val.to_str() {
            if let Some(token) = auth_str
                .strip_prefix("Bearer ")
                .or_else(|| auth_str.strip_prefix("bearer "))
            {
                let trimmed = token.trim();
                if !trimmed.is_empty() {
                    return Some(trimmed.to_owned());
                }
            }
        }
    }

    if let Some(query) = parts.uri.query() {
        for pair in query.split('&') {
            if let Some((key, val)) = pair.split_once('=') {
                if key == "token" && !val.is_empty() {
                    return Some(percent_decode(val));
                }
            }
        }
    }

    None
}

fn percent_decode(input: &str) -> String {
    let bytes = input.as_bytes();
    let mut out = Vec::with_capacity(bytes.len());
    let mut idx = 0;
    while idx < bytes.len() {
        if bytes[idx] == b'%' && idx + 2 < bytes.len() {
            if let (Some(hi), Some(lo)) = (hex_val(bytes[idx + 1]), hex_val(bytes[idx + 2])) {
                out.push((hi << 4) | lo);
                idx += 3;
                continue;
            }
        } else if bytes[idx] == b'+' {
            out.push(b' ');
            idx += 1;
            continue;
        }
        out.push(bytes[idx]);
        idx += 1;
    }
    String::from_utf8_lossy(&out).into_owned()
}

fn hex_val(b: u8) -> Option<u8> {
    match b {
        b'0'..=b'9' => Some(b - b'0'),
        b'a'..=b'f' => Some(b - b'a' + 10),
        b'A'..=b'F' => Some(b - b'A' + 10),
        _ => None,
    }
}

impl FromRequestParts<AppState> for AuthUser {
    type Rejection = ServerError;

    async fn from_request_parts(
        parts: &mut Parts,
        state: &AppState,
    ) -> Result<Self, Self::Rejection> {
        let token = extract_bearer_or_query_token(parts)
            .ok_or_else(|| ServerError::Unauthorized("missing authorization token".to_owned()))?;
        authenticate_token(state, &token).await
    }
}

pub async fn setup_status(
    State(state): State<AppState>,
) -> Result<Json<SetupStatusResponse>, ServerError> {
    let count: i64 = sqlx::query_scalar("SELECT COUNT(*) FROM users")
        .fetch_one(&state.pool)
        .await?;
    Ok(Json(SetupStatusResponse {
        needs_setup: count == 0,
    }))
}

pub async fn setup_admin(
    State(state): State<AppState>,
    Json(req): Json<SetupAdminRequest>,
) -> Result<(StatusCode, Json<AuthTokenResponse>), ServerError> {
    let username = validate_credentials(&req.username, &req.password)?;
    let password_hash = hash_password(&req.password)?;
    let user_id = Uuid::new_v4();
    let now = Utc::now();
    let now_str = now.to_rfc3339();

    let mut tx = state.pool.begin().await?;
    let existing_count: i64 = sqlx::query_scalar("SELECT COUNT(*) FROM users")
        .fetch_one(&mut *tx)
        .await?;

    if existing_count > 0 {
        tx.rollback().await?;
        return Err(ServerError::forbidden(
            "SETUP_LOCKED",
            "initial admin setup has already been completed",
        ));
    }

    sqlx::query(
        "INSERT INTO users (id, username, password_hash, is_admin, created_at)
         VALUES (?, ?, ?, 1, ?)",
    )
    .bind(user_id.to_string())
    .bind(&username)
    .bind(&password_hash)
    .bind(&now_str)
    .execute(&mut *tx)
    .await?;

    tx.commit().await?;

    let user = UserDto {
        id: user_id,
        username,
        is_admin: true,
        created_at: now,
    };
    let (access_token, expires_at) = issue_jwt(&user, &state.jwt_secret)?;

    Ok((
        StatusCode::CREATED,
        Json(AuthTokenResponse {
            access_token,
            token_type: "Bearer".to_owned(),
            expires_at,
            user,
        }),
    ))
}

pub async fn login(
    State(state): State<AppState>,
    Json(req): Json<LoginRequest>,
) -> Result<Json<AuthTokenResponse>, ServerError> {
    let username = req.username.trim();
    if username.is_empty() || req.password.is_empty() {
        return Err(ServerError::bad_request(
            "INVALID_CREDENTIALS",
            "username and password are required",
        ));
    }

    let row: Option<UserRow> = sqlx::query_as(
        "SELECT id, username, password_hash, is_admin, created_at FROM users WHERE username = ?",
    )
    .bind(username)
    .fetch_optional(&state.pool)
    .await?;

    let user_row = row.ok_or_else(|| {
        ServerError::Unauthorized("invalid username or password".to_owned())
    })?;

    if !verify_password(&req.password, &user_row.password_hash)? {
        return Err(ServerError::Unauthorized(
            "invalid username or password".to_owned(),
        ));
    }

    let user = user_dto_from_row(&user_row)?;
    let (access_token, expires_at) = issue_jwt(&user, &state.jwt_secret)?;

    Ok(Json(AuthTokenResponse {
        access_token,
        token_type: "Bearer".to_owned(),
        expires_at,
        user,
    }))
}

pub async fn me(
    State(state): State<AppState>,
    auth: AuthUser,
) -> Result<Json<UserDto>, ServerError> {
    let row: Option<UserRow> = sqlx::query_as(
        "SELECT id, username, password_hash, is_admin, created_at FROM users WHERE id = ?",
    )
    .bind(auth.id.to_string())
    .fetch_optional(&state.pool)
    .await?;

    let user_row =
        row.ok_or_else(|| ServerError::Unauthorized("user account not found".to_owned()))?;
    Ok(Json(user_dto_from_row(&user_row)?))
}

pub async fn list_device_tokens(
    State(state): State<AppState>,
    auth: AuthUser,
) -> Result<Json<Vec<DeviceTokenDto>>, ServerError> {
    let rows: Vec<DeviceTokenRow> = sqlx::query_as(
        "SELECT id, device_name, created_at, last_used_at, revoked_at
         FROM device_tokens
         WHERE user_id = ?
         ORDER BY created_at DESC",
    )
    .bind(auth.id.to_string())
    .fetch_all(&state.pool)
    .await?;

    let mut out = Vec::with_capacity(rows.len());
    for row in rows {
        out.push(DeviceTokenDto {
            id: parse_uuid(&row.id, "device_token.id")?,
            device_name: row.device_name,
            created_at: parse_datetime(&row.created_at, "device_token.created_at")?,
            last_used_at: row
                .last_used_at
                .as_deref()
                .map(|s| parse_datetime(s, "device_token.last_used_at"))
                .transpose()?,
            revoked_at: row
                .revoked_at
                .as_deref()
                .map(|s| parse_datetime(s, "device_token.revoked_at"))
                .transpose()?,
        });
    }

    Ok(Json(out))
}

pub async fn create_device_token(
    State(state): State<AppState>,
    auth: AuthUser,
    Json(req): Json<CreateDeviceTokenRequest>,
) -> Result<(StatusCode, Json<CreateDeviceTokenResponse>), ServerError> {
    let device_name = req.device_name.trim();
    if device_name.is_empty() || device_name.len() > 64 {
        return Err(ServerError::bad_request(
            "INVALID_DEVICE_NAME",
            "device_name must be between 1 and 64 characters",
        ));
    }

    let mut secret_bytes = [0u8; 32];
    rand::thread_rng().fill_bytes(&mut secret_bytes);
    let plaintext_token = format!("{DEVICE_TOKEN_PREFIX}{}", bytes_to_hex(&secret_bytes));
    let token_hash = hash_bytes(plaintext_token.as_bytes());

    let token_id = Uuid::new_v4();
    let now = Utc::now();
    let now_str = now.to_rfc3339();

    sqlx::query(
        "INSERT INTO device_tokens (id, user_id, device_name, token_hash, created_at)
         VALUES (?, ?, ?, ?, ?)",
    )
    .bind(token_id.to_string())
    .bind(auth.id.to_string())
    .bind(device_name)
    .bind(&token_hash)
    .bind(&now_str)
    .execute(&state.pool)
    .await?;

    Ok((
        StatusCode::CREATED,
        Json(CreateDeviceTokenResponse {
            token: plaintext_token,
            device: DeviceTokenDto {
                id: token_id,
                device_name: device_name.to_owned(),
                created_at: now,
                last_used_at: None,
                revoked_at: None,
            },
        }),
    ))
}

pub async fn revoke_device_token(
    State(state): State<AppState>,
    auth: AuthUser,
    AxumPath(device_id): AxumPath<Uuid>,
) -> Result<StatusCode, ServerError> {
    let now = Utc::now().to_rfc3339();
    let res = sqlx::query(
        "UPDATE device_tokens
         SET revoked_at = COALESCE(revoked_at, ?)
         WHERE id = ? AND user_id = ?",
    )
    .bind(&now)
    .bind(device_id.to_string())
    .bind(auth.id.to_string())
    .execute(&state.pool)
    .await?;

    if res.rows_affected() == 0 {
        return Err(ServerError::NotFound(format!(
            "device token '{device_id}' not found"
        )));
    }

    Ok(StatusCode::NO_CONTENT)
}

/// Fetches a user record by ID for internal lookups.
pub async fn fetch_user_by_id(pool: &SqlitePool, user_id: Uuid) -> Result<Option<UserDto>, ServerError> {
    let row: Option<UserRow> = sqlx::query_as(
        "SELECT id, username, password_hash, is_admin, created_at FROM users WHERE id = ?",
    )
    .bind(user_id.to_string())
    .fetch_optional(pool)
    .await?;

    row.as_ref().map(user_dto_from_row).transpose()
}
