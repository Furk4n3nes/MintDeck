//! Rustls TLS acceptor construction for the MintDeck embedded LAN server.
//!
//! Enforces:
//! - `rustls` `ring` crypto provider (installed idempotently)
//! - TLS 1.2 and TLS 1.3 support
//! - Server sends **only** the leaf certificate (Root CA is never included in
//!   the server handshake chain)
//! - ALPN restricted to `http/1.1` for predictable WebSocket upgrade support

use std::sync::Arc;

use rustls::ServerConfig;
use tokio_rustls::TlsAcceptor;

use crate::error::{AppError, AppResult};
use crate::security::pki::LoadedServerTlsMaterial;

/// Installs the `ring` crypto provider as the process-wide Rustls default if
/// not already installed.
pub fn ensure_crypto_provider() {
    let _ = rustls::crypto::ring::default_provider().install_default();
}

/// Builds a [`TlsAcceptor`] configured with **only** the server leaf
/// certificate and private key, TLS 1.2 + TLS 1.3, and `http/1.1` ALPN.
pub fn build_tls_acceptor(material: LoadedServerTlsMaterial) -> AppResult<TlsAcceptor> {
    ensure_crypto_provider();

    let mut config = ServerConfig::builder()
        .with_no_client_auth()
        .with_single_cert(vec![material.leaf_cert_der], material.leaf_key_der)
        .map_err(|err| AppError::Security(format!("failed to build rustls ServerConfig: {err}")))?;

    config.alpn_protocols = vec![b"http/1.1".to_vec()];

    Ok(TlsAcceptor::from(Arc::new(config)))
}
