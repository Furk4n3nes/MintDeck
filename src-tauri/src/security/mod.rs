//! Security module.
//!
//! MintDeck operates strictly on the user's private local network over
//! unencrypted HTTP + WebSocket (no TLS/HTTPS/WSS or certificate management).
//! Phase 4 provides local QR code generation (`qr`) and CSPRNG + HMAC-SHA256
//! device pairing & credential verification (`auth`).

pub mod auth;
pub mod qr;
