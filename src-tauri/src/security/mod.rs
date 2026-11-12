//! Security module.
//!
//! MintDeck operates strictly on the user's private local network over
//! unencrypted HTTP + WebSocket (no TLS/HTTPS/WSS or certificate management).
//! Device pairing, `claim_secret`, and token authentication belong to Phase 7.
