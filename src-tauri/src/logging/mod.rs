//! Structured logging initialization for MintDeck.
//!
//! Security rule: callers must never pass credentials, tokens, `claim_secret`,
//! host pepper keys, or private TLS/CA keys into log fields or messages.

use std::sync::OnceLock;
use tracing_subscriber::EnvFilter;

use crate::error::{AppError, AppResult};

static LOGGING_INITIALIZED: OnceLock<()> = OnceLock::new();

/// Initializes structured `tracing` logging once per process.
///
/// Defaults to `mintdeck_lib=info,mintdeck=info,warn` and can be overridden via
/// the standard `RUST_LOG` environment variable.
pub fn init_logging() -> AppResult<()> {
    if LOGGING_INITIALIZED.get().is_some() {
        return Ok(());
    }

    let filter = EnvFilter::try_from_default_env()
        .unwrap_or_else(|_| EnvFilter::new("mintdeck_lib=info,mintdeck=info,warn"));

    tracing_subscriber::fmt()
        .with_env_filter(filter)
        .with_target(true)
        .with_level(true)
        .with_thread_ids(false)
        .try_init()
        .map_err(|err| AppError::Logging(err.to_string()))?;

    let _ = LOGGING_INITIALIZED.set(());
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn init_logging_is_idempotent() {
        // Calling twice in the same test process must not panic or error once initialized.
        let _ = init_logging();
        let second = init_logging();
        assert!(second.is_ok());
    }
}
