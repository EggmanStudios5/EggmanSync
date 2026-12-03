use axum::http::StatusCode;
use axum::response::{IntoResponse, Response};
use axum::Json;
use eggman_common::{ApiErrorResponse, CommonError};
use thiserror::Error;

/// Unified server error type mapped cleanly to HTTP status codes and JSON error bodies.
#[derive(Debug, Error)]
pub enum ServerError {
    #[error("{message}")]
    BadRequest {
        code: String,
        message: String,
        details: Option<serde_json::Value>,
    },

    #[error("unauthorized: {0}")]
    Unauthorized(String),

    #[error("{message}")]
    Forbidden { code: String, message: String },

    #[error("not found: {0}")]
    NotFound(String),

    #[error("conflict: {message}")]
    Conflict {
        message: String,
        details: Option<serde_json::Value>,
    },

    #[error("payload too large: {0}")]
    PayloadTooLarge(String),

    #[error(transparent)]
    Common(#[from] CommonError),

    #[error("database error: {0}")]
    Database(#[from] sqlx::Error),

    #[error("I/O error: {0}")]
    Io(#[from] std::io::Error),

    #[error("internal error: {0}")]
    Internal(String),
}

impl ServerError {
    pub fn bad_request(code: impl Into<String>, message: impl Into<String>) -> Self {
        Self::BadRequest {
            code: code.into(),
            message: message.into(),
            details: None,
        }
    }

    pub fn bad_request_with_details(
        code: impl Into<String>,
        message: impl Into<String>,
        details: serde_json::Value,
    ) -> Self {
        Self::BadRequest {
            code: code.into(),
            message: message.into(),
            details: Some(details),
        }
    }

    pub fn forbidden(code: impl Into<String>, message: impl Into<String>) -> Self {
        Self::Forbidden {
            code: code.into(),
            message: message.into(),
        }
    }

    pub fn conflict(message: impl Into<String>) -> Self {
        Self::Conflict {
            message: message.into(),
            details: None,
        }
    }

    pub fn conflict_with_details(
        message: impl Into<String>,
        details: serde_json::Value,
    ) -> Self {
        Self::Conflict {
            message: message.into(),
            details: Some(details),
        }
    }
}

impl IntoResponse for ServerError {
    fn into_response(self) -> Response {
        let (status, body) = match self {
            Self::BadRequest {
                code,
                message,
                details,
            } => (
                StatusCode::BAD_REQUEST,
                ApiErrorResponse {
                    code,
                    message,
                    details,
                },
            ),
            Self::Unauthorized(message) => (
                StatusCode::UNAUTHORIZED,
                ApiErrorResponse::new("UNAUTHORIZED", message),
            ),
            Self::Forbidden { code, message } => (
                StatusCode::FORBIDDEN,
                ApiErrorResponse::new(code, message),
            ),
            Self::NotFound(message) => (
                StatusCode::NOT_FOUND,
                ApiErrorResponse::new("NOT_FOUND", message),
            ),
            Self::Conflict { message, details } => (
                StatusCode::CONFLICT,
                ApiErrorResponse {
                    code: "CONFLICT".to_owned(),
                    message,
                    details,
                },
            ),
            Self::PayloadTooLarge(message) => (
                StatusCode::PAYLOAD_TOO_LARGE,
                ApiErrorResponse::new("PAYLOAD_TOO_LARGE", message),
            ),
            Self::Common(err) => match err {
                CommonError::InvalidPath { .. } => (
                    StatusCode::BAD_REQUEST,
                    ApiErrorResponse::new("INVALID_PATH", err.to_string()),
                ),
                CommonError::PathEscape { .. } => (
                    StatusCode::BAD_REQUEST,
                    ApiErrorResponse::new("PATH_ESCAPE", err.to_string()),
                ),
                CommonError::InvalidHash { .. } => (
                    StatusCode::BAD_REQUEST,
                    ApiErrorResponse::new("INVALID_HASH", err.to_string()),
                ),
                CommonError::HashMismatch { .. } => (
                    StatusCode::BAD_REQUEST,
                    ApiErrorResponse::new("HASH_MISMATCH", err.to_string()),
                ),
                CommonError::ChunkCountMismatch { .. } => (
                    StatusCode::BAD_REQUEST,
                    ApiErrorResponse::new("CHUNK_COUNT_MISMATCH", err.to_string()),
                ),
                CommonError::SizeMismatch { .. } => (
                    StatusCode::BAD_REQUEST,
                    ApiErrorResponse::new("SIZE_MISMATCH", err.to_string()),
                ),
                CommonError::InvalidConfig(_) => (
                    StatusCode::BAD_REQUEST,
                    ApiErrorResponse::new("INVALID_CONFIG", err.to_string()),
                ),
                CommonError::Io(io_err) => {
                    tracing::error!(error = %io_err, "common I/O error");
                    (
                        StatusCode::INTERNAL_SERVER_ERROR,
                        ApiErrorResponse::new("INTERNAL_ERROR", "internal storage error"),
                    )
                }
            },
            Self::Database(db_err) => {
                tracing::error!(error = %db_err, "database error");
                (
                    StatusCode::INTERNAL_SERVER_ERROR,
                    ApiErrorResponse::new("INTERNAL_ERROR", "internal database error"),
                )
            }
            Self::Io(io_err) => {
                tracing::error!(error = %io_err, "I/O error");
                (
                    StatusCode::INTERNAL_SERVER_ERROR,
                    ApiErrorResponse::new("INTERNAL_ERROR", "internal I/O error"),
                )
            }
            Self::Internal(msg) => {
                tracing::error!(error = %msg, "internal server error");
                (
                    StatusCode::INTERNAL_SERVER_ERROR,
                    ApiErrorResponse::new("INTERNAL_ERROR", "internal server error"),
                )
            }
        };

        (status, Json(body)).into_response()
    }
}
