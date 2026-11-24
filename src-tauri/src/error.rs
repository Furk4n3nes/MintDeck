use serde::Serialize;
use thiserror::Error;

/// Structured internal application error type.
///
/// Internal diagnostic details are logged via `tracing` and must never be
/// leaked verbatim to untrusted callers. Use [`IpcError`] at the Tauri IPC
/// boundary.
#[derive(Debug, Error)]
pub enum AppError {
    #[error("configuration error: {0}")]
    Config(String),

    #[error("filesystem error: {0}")]
    Filesystem(String),

    #[error("database error: {0}")]
    Database(String),

    #[error("database migration error: {0}")]
    Migration(String),

    #[error("validation error: {0}")]
    Validation(String),

    #[error("logging initialization error: {0}")]
    Logging(String),

    #[error("security error: {0}")]
    Security(String),

    #[error("unsupported error: {0}")]
    Unsupported(String),

    #[error("network error: {0}")]
    Network(String),

    #[error("runtime error: {0}")]
    Runtime(String),
}

pub type AppResult<T> = Result<T, AppError>;

/// Safe, structured error payload serialized across the Tauri IPC boundary.
#[derive(Debug, Clone, Serialize, PartialEq, Eq)]
pub struct IpcError {
    pub code: &'static str,
    pub message: String,
}

impl From<&AppError> for IpcError {
    fn from(err: &AppError) -> Self {
        match err {
            AppError::Config(_) => Self {
                code: "CONFIG_ERROR",
                message: "Application configuration could not be loaded.".to_string(),
            },
            AppError::Filesystem(_) => Self {
                code: "FILESYSTEM_ERROR",
                message: "Local application data directory is unavailable.".to_string(),
            },
            AppError::Database(_) => Self {
                code: "DATABASE_ERROR",
                message: "A local database error occurred.".to_string(),
            },
            AppError::Migration(_) => Self {
                code: "MIGRATION_ERROR",
                message: "Database schema verification or migration failed.".to_string(),
            },
            AppError::Validation(msg) => Self {
                code: "VALIDATION_ERROR",
                message: msg.clone(),
            },
            AppError::Logging(_) => Self {
                code: "LOGGING_ERROR",
                message: "Logging subsystem initialization failed.".to_string(),
            },
            AppError::Security(_) => Self {
                code: "SECURITY_ERROR",
                message: "A local certificate or security subsystem error occurred.".to_string(),
            },
            AppError::Unsupported(msg) => Self {
                code: "UNSUPPORTED",
                message: msg.clone(),
            },
            AppError::Network(msg) => Self {
                code: "NETWORK_ERROR",
                message: msg.clone(),
            },
            AppError::Runtime(_) => Self {
                code: "RUNTIME_ERROR",
                message: "An internal application error occurred.".to_string(),
            },
        }
    }
}

impl From<AppError> for IpcError {
    fn from(err: AppError) -> Self {
        Self::from(&err)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn ipc_error_redacts_internal_database_details() {
        let internal = AppError::Database("sqlite path /secret/internal.db failed".to_string());
        let ipc: IpcError = internal.into();

        assert_eq!(ipc.code, "DATABASE_ERROR");
        assert!(!ipc.message.contains("/secret/internal.db"));
    }

    #[test]
    fn ipc_error_preserves_safe_validation_message() {
        let err = AppError::Validation("server_port must be between 1024 and 65535".to_string());
        let ipc: IpcError = err.into();

        assert_eq!(ipc.code, "VALIDATION_ERROR");
        assert_eq!(ipc.message, "server_port must be between 1024 and 65535");
    }
}
